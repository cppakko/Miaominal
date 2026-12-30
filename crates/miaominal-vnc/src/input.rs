use crate::{Failure, connect::Client};
use std::collections::BTreeSet;
use vnc::X11Event;
use zeroize::Zeroizing;

/// Upper bound on clipboard text accepted in either direction (256 KiB).
pub const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

pub enum Input {
    Key { keysym: u32, down: bool },
    Pointer { x: u16, y: u16, buttons: u8 },
    Clipboard(Zeroizing<String>),
    Release,
    Refresh,
}

#[derive(Default)]
pub(crate) struct Held {
    keys: BTreeSet<u32>,
    pointer: Option<(u16, u16)>,
}

impl Held {
    pub(crate) fn has_held(&self) -> bool {
        !self.keys.is_empty() || self.pointer.is_some()
    }

    pub(crate) async fn send(&mut self, client: &mut Client, input: Input) -> Result<(), Failure> {
        // Update held state only after the writer accepted the event so that
        // cancellation mid-release can resume with the remaining keys.
        match input {
            Input::Key { keysym, down } => {
                client
                    .send(X11Event::KeyEvent((keysym, down).into()))
                    .await?;
                if down {
                    self.keys.insert(keysym);
                } else {
                    self.keys.remove(&keysym);
                }
            }
            Input::Pointer { x, y, buttons } => {
                client
                    .send(X11Event::PointerEvent((x, y, buttons).into()))
                    .await?;
                self.pointer = (buttons != 0).then_some((x, y));
            }
            Input::Clipboard(mut text) => {
                if !text.is_empty() && text.len() <= MAX_CLIPBOARD_BYTES {
                    let payload = std::mem::take(&mut *text);
                    client.send(X11Event::CopyText(payload)).await?;
                }
            }
            Input::Refresh => client.send(X11Event::FullRefresh).await?,
            Input::Release => {
                while let Some(&key) = self.keys.first() {
                    client.send(X11Event::KeyEvent((key, false).into())).await?;
                    self.keys.remove(&key);
                }
                if let Some((x, y)) = self.pointer {
                    client
                        .send(X11Event::PointerEvent((x, y, 0).into()))
                        .await?;
                    self.pointer = None;
                }
            }
        }
        Ok(())
    }
}
