//! Events shared by the remote desktop tabs and their window.
pub(in crate::ui) enum DesktopEvent {
    Status(String),
    Connected,
    Interrupted(String),
    ChromeChanged,
    Close,
    #[cfg(feature = "embedded-rdp")]
    Feedback(String),
    #[cfg(feature = "embedded-rdp")]
    OverlayDismissed(crate::ui::contracts::overlay::OverlaySnapshot),
    #[cfg(feature = "embedded-rdp")]
    Reconnect,
    #[cfg(feature = "embedded-rdp")]
    External,
    #[cfg(feature = "embedded-vnc")]
    ConnectVnc {
        generation: u64,
        destination: Option<(String, u16)>,
        ask_password: bool,
    },
}
