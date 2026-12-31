#[path = "ssh/session.rs"]
mod session;

#[path = "ssh/auth.rs"]
mod auth;

#[path = "ssh/forwarding.rs"]
mod forwarding;

#[path = "ssh/channel_session.rs"]
mod channel_session;

#[path = "ssh/monitor.rs"]
mod monitor;
pub use monitor::observe_exec_stderr;

#[path = "ssh/transport.rs"]
pub mod transport;

#[path = "ssh/profile_connector.rs"]
mod profile_connector;

#[path = "ssh/bridge.rs"]
pub mod bridge;

#[path = "ssh/bridge_ipc.rs"]
mod bridge_ipc;

#[path = "ssh/bridge_server.rs"]
mod bridge_server;

pub use auth::{authenticate, hydrate_profile_from_secrets, list_local_agent_identities};
pub use bridge::{SshBridgeEndpoint, SshBridgeRoute, SshBridgeStatus, SshBridgeSyncResult};
pub use bridge_ipc::{
    SshBridgeConnection, SshBridgeHelperArgs, SshBridgeListener, SshBridgeRouteRequest,
    SshBridgeRouteResponse, SshBridgeRouteTable, SshBridgeStream, accept_route_request,
    accept_route_request_with, connect_endpoint, parse_ssh_bridge_helper_args, read_control_frame,
    request_route, run_ssh_bridge_helper, write_control_frame,
};
pub use bridge_server::{
    SshBridgeServerIdentity, run_ssh_bridge_server, run_ssh_bridge_server_with_shutdown,
};
pub use channel_session::{
    ChannelCommand, ChannelCommandSender, ChannelConnection, ChannelEvent, ChannelEventReceiver,
    ChannelKind, build_cwd_command, parse_signal, shell_escape_path, start_channel_session,
};
pub use forwarding::{
    LocalForwardBindingPolicy, PortForwardBinding, PortForwardFailure, PortForwardFailureKind,
    start_port_forward_session, start_port_forward_session_with_policy,
};
pub use miaominal_core::forwarding::{
    AgentIdentitySummary, HostKeyDecision, HostKeyPrompt, KbiChallenge, SessionMonitorSnapshot,
};
pub use profile_connector::{
    BridgeCredentialReadiness, ConnectedSshRoute, ProfileConnector, is_bridge_vault_locked_error,
};
#[allow(unused_imports)]
pub use session::SessionConnection;
pub use session::connection::set_network_timeouts as set_ssh_network_timeouts;
pub use session::{
    AuthenticationRequest, HostKeyRequest, SessionCancellation, SessionChannels, SessionCommand,
    SessionCommandSender, SessionEvent, SessionEventReceiver, SessionHop, SessionPhase,
    SessionPhaseChange, connect_interactive_route, connection, execute_profile_command,
    execute_profile_pty_command, session_channels, start_session,
};
