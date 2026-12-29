mod application;
pub mod assets;
pub mod bridge_security_platform;
pub(crate) mod components;
pub(crate) mod contracts;
pub(crate) mod features;
pub mod i18n;
pub(crate) mod licenses;
mod shell;
mod system_tray;
pub(crate) mod theme;
pub(crate) mod utils;
mod windowing;
pub(crate) mod workspace;

pub use application::{initialize_application_state, reload_application_state};
pub use components::prompt::open_startup_error;
#[cfg(feature = "embedded-rdp")]
pub use features::rdp::Desktop as RdpDesktop;
#[cfg(feature = "embedded-vnc")]
pub use features::vnc::Desktop as VncDesktop;
pub use shell::{AppView, AppWindowRole, open_settings_from_menu};
pub use system_tray::{
    configure_detached_window_close, configure_main_window_close, initialize_system_tray,
    quit_application, request_main_window_close, restore_main_window, sync_system_tray,
};
pub use windowing::{
    DetachedWindowPlacement, DetachedWindowTarget, register_detached_window_opener,
};
