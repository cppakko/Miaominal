//! Desktop-only, transient sessions. No external client detection, persisted credentials or logs.
use crate::RdpService;
use miaominal_rdp::embedded::Connection;
use tokio::runtime::Handle;
use zeroize::Zeroizing;

pub use miaominal_rdp::embedded::{
    Button, ClipboardAction, ClipboardError, ClipboardResult, Failure, Frame, Input, Session,
    Stage, Status, Update, Updates,
};

/// Binds the credential-bearing request to its validated host and optional
/// tunnel. Only the service can construct or consume it.
pub struct PreparedDesktop {
    pub(crate) profile: miaominal_core::profile::SessionProfile,
    pub(crate) connection: Connection,
    pub(crate) tunnel: Option<(String, std::net::SocketAddr)>,
}

impl RdpService {
    /// Start a direct connection using credentials supplied for just this session.
    pub fn connect_direct(
        runtime: &Handle,
        host: &str,
        port: u16,
        username: &str,
        password: Zeroizing<String>,
    ) -> Result<(Session, Updates), Failure> {
        let target = Connection::new(host, port, username, password)?;
        Ok(Session::start(runtime, target))
    }
}
