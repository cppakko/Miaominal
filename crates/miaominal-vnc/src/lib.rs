//! Password-only RFB sessions. The caller owns routing and user consent.
mod connect;
mod driver;
mod error;
mod framebuffer;
mod input;
mod metrics;

pub use driver::{Frames, Media, Session, SessionOptions, Status, Update, Updates};
pub use error::Failure;
pub use framebuffer::{Cursor, Frame, TILE_SIZE, TilePatch};
pub use input::{Input, MAX_CLIPBOARD_BYTES};
