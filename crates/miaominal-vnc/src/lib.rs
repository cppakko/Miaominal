//! Password-only RFB prototype. The caller owns routing and user consent.
mod connect;
mod driver;
mod framebuffer;
mod input;

pub use driver::{Session, Status, Update, Updates};
pub use framebuffer::Frame;
pub use input::Input;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("Enter a host and a TCP port from 1 to 65535")]
    InvalidTarget,
    #[error("VNC requires a password of 1–8 bytes (UTF-8)")]
    InvalidPassword,
    #[error("Could not connect to the VNC host")]
    Connect,
    #[error("Connection timed out")]
    ConnectTimeout,
    #[error("VNC handshake timed out")]
    HandshakeTimeout,
    #[error("Unsupported RFB version or invalid handshake")]
    Handshake,
    #[error("The server does not offer VNC password authentication")]
    UnsupportedSecurity,
    #[error("VNC authentication failed")]
    Authentication,
    #[error("Invalid or unsupported desktop image")]
    Display,
    #[error("VNC connection closed")]
    Disconnected,
    #[error("Input queue stalled. Session closed to avoid stuck keys")]
    InputStalled,
}
