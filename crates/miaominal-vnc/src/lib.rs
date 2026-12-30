//! Authenticated RFB sessions (VncAuth, VeNCrypt X509Vnc TLS, Apple ARD).
//! The caller owns routing and user consent.
mod connect;
mod driver;
mod error;
mod framebuffer;
mod input;
mod metrics;
mod tls;

pub use connect::Auth;
pub use driver::{Frames, Media, Session, SessionOptions, Status, Update, Updates};
pub use error::Failure;
pub use framebuffer::{Cursor, Frame, TILE_SIZE, TilePatch};
pub use input::{Input, MAX_CLIPBOARD_BYTES};
pub use tls::{CertificateIssue, CertificatePrompt, TlsConfig};
