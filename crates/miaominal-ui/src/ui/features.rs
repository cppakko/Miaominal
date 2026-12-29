#[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
pub(in crate::ui) mod desktop;
#[cfg(feature = "embedded-rdp")]
pub mod rdp;
pub(in crate::ui) mod session;
#[cfg(feature = "embedded-vnc")]
pub mod vnc;

pub(in crate::ui) mod agent;
pub(in crate::ui) mod forwarding;
pub(in crate::ui) mod hosts;
pub(in crate::ui) mod keychain;
pub(in crate::ui) mod settings;
pub(in crate::ui) mod sftp;
pub(in crate::ui) mod snippets;
pub(in crate::ui) mod trusted_hosts;

pub(in crate::ui) mod search;
