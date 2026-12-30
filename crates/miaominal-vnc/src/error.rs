#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("Enter a host and a TCP port from 1 to 65535")]
    InvalidTarget,
    #[error("VNC requires a password of 1–8 bytes (UTF-8)")]
    InvalidPassword,
    #[error("Apple Remote Desktop requires a username and password of 1–63 bytes each")]
    InvalidCredentials,
    #[error("Could not connect to the VNC host")]
    Connect,
    #[error("Connection timed out")]
    ConnectTimeout,
    #[error("VNC handshake timed out")]
    HandshakeTimeout,
    #[error("Unsupported RFB version or invalid handshake")]
    Handshake,
    #[error("The VNC server rejected the connection")]
    Rejected,
    #[error("The server does not offer a supported VNC security type")]
    UnsupportedSecurity,
    #[error("Could not verify the VNC server TLS certificate")]
    Certificate,
    #[error("VNC authentication failed")]
    Authentication,
    #[error("Invalid or unsupported desktop image")]
    Display,
    #[error("VNC connection closed")]
    Disconnected,
    #[error("Input queue stalled. Session closed to avoid stuck keys")]
    InputStalled,
}
