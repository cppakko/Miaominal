# Remote desktop clients

The default build keeps the external clients. The standalone GPUI prototype uses
`cargo run --locked -p miaominal-ui --features embedded-rdp --example rdp`.
Enter the certificate's DNS name or matching IP, port, username (optionally
`DOMAIN\user` or UPN) and password in the window. Enter connects, Escape
cancels setup and Ctrl+Alt+Esc releases control. Click the desktop to resume.
The example has no saved profiles and takes no credential arguments.

## P0 implementation evidence

IronRDP 0.19 declares Rust 1.94. The optional `embedded` feature selects core,
PDU, connector, session, graphics and input plus `ironrdp-tokio` 0.14 without an
HTTP client and `ironrdp-tls` 0.3.2 with `rustls-aws-lc-rs`. The desktop service
and UI opt in with `embedded-rdp`. The `ironrdp-client` 0.3 high-level loop
applies server redirections before notifying the consumer. The module-level
API gives this implementation control of the destination and each handshake
step, including reactivation. It rejects redirects and legacy logons.

By source inspection, only HYBRID / HYBRID_EX are accepted. Rustls Strict uses
WebPKI with platform roots and name verification. Untrusted certificates fail
closed. CredSSP uses the TLS peer key and NTLM within TLS. Kerberos-only sites
and servers lacking Fast-Path input are unsupported. The RDP connector retains
no password for reactivation. The UI clears the masked field on submission.
The toolkit and SSPI own additional temporary allocations whose erasure is
not guaranteed. No desktop pixels or credentials are persisted by this path.

| Target | Dependency inspection | Build evidence | Connection, input, performance, cleanup |
| --- | --- | --- | --- |
| Windows x64 MSVC | Schannel roots, AWS-LC, libz-sys | Example and services `cargo check --locked` with Rust 1.100.1 | Pending |
| macOS arm64 | Security Framework, async-dnssd, AWS-LC, libz-sys | Dependency tree only | Pending |
| Linux x64 GNU | openssl-probe for roots, AWS-LC, libz-sys | Dependency tree only | Pending |

Allow for a native C toolchain for AWS-LC and zlib. The SSPI graph also brings
`cryptoki-sys` through smart card dependencies, without enabling RDP device
redirection. Packaging, signing, third-party notices and minimum compiler for
the entire resolved graph require verification before shipping.

## Saved hosts (P1)

Select RDP in the host editor for an independent Windows host. The address,
port, username, optional domain, group and tags are metadata. Qualified usernames
win over a separate domain. A password uses the host ID's secret store slot.
Duplicating a host creates a new ID without credentials. Switching into or out
of RDP allocates a fresh host ID and clears the old credential slots. This
keeps stale SSH reconnects from reading a desktop password. References to the
old host need to be updated. SSH shortcut password reuse requires explicit opt-in.
Clients that cannot accept credentials securely request them themselves.

Until older writers preserve the RDP configuration, standalone RDP hosts and
passwords stay local. Pull, overwrite and cleanup preserve those IDs. Android
hides desktop profiles. Avoid editing the same local files with an old desktop
client. Desktop and Android Rust compilation were checked on Windows. External
client launches, credential rollback and sync round trips remain unverified.

## Workspace integration (P2)

Build the application with `cargo run --locked -p miaominal --features embedded-rdp`.
In the RDP host editor choose **In a tab**, or select the device default in
remote desktop settings. **Default** follows that local setting, initially
external to preserve upgrades. A build without the engine reports an explicit
embedded preference as unavailable. No client detection is required to connect
in a tab. An unsaved password is requested in the tab. The status center and
tab operate on the same session. A closed tab remembers only the host ID.
Reopening resolves the profile and credentials again. Terminal splits and
cross-window transfers exclude desktop tabs. Runtime interaction is pending.

## Display and input (P3)

The display menu selects Fit, Actual size (device pixels), or Dynamic. Dynamic
uses the Display Control channel when available and otherwise keeps local fit.
Use the scrollbars or Alt+wheel to pan an actual-size desktop. The actions menu
sends Ctrl+Alt+Del and offers one-shot clipboard transfers. Each explicit send
or receive grants one session up to 15 seconds to transfer Unicode text, capped
at 256 KiB. Releasing control, hiding the tab, or losing focus revokes pending
access. Bytes already sent cannot be withdrawn. File transfers are disabled.
Disconnect returns to the sign-in view for a manual reconnect. Fullscreen acts
on the current window. These controls require real-window verification.

## SSH transport and lifecycle (P4)

Select **SSH tunnel** and a saved SSH host in the RDP editor. The SSH exit
opens the Windows host and port using the existing forwarding service, including
its jump chain, host key checks and interactive authentication. The SSH shortcut
still targets loopback on that SSH host. Both modes use the SSH profile for
SSH authentication and the desktop profile for Windows sign-in when present.

Each embedded connection owns a separate ephemeral loopback listener. Only TCP
uses its address. Strict TLS and CredSSP identify the Windows destination.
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
or live sign-ins have been performed. Keep this engine opt-in pending evidence.
