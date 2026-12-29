use crate::Failure;
use std::collections::BTreeSet;
use vnc::{VncClient, X11Event};

pub enum Input {
    Key { keysym: u32, down: bool },
    Pointer { x: u16, y: u16, buttons: u8 },
    Release,
    Refresh,
}

#[derive(Default)]
pub(crate) struct Held {
    keys: BTreeSet<u32>,
    pointer: Option<(u16, u16)>,
}

impl Held {
    pub(crate) async fn send(&mut self, client: &VncClient, input: Input) -> Result<(), Failure> {
        let event = match input {
            Input::Key { keysym, down } => {
                if down {
                    self.keys.insert(keysym);
                } else {
                    self.keys.remove(&keysym);
                }
                X11Event::KeyEvent((keysym, down).into())
            }
            Input::Pointer { x, y, buttons } => {
                self.pointer = (buttons != 0).then_some((x, y));
                X11Event::PointerEvent((x, y, buttons).into())
            }
            Input::Refresh => X11Event::FullRefresh,
            Input::Release => {
                for key in std::mem::take(&mut self.keys) {
                    send(client, X11Event::KeyEvent((key, false).into())).await?;
                }
                if let Some((x, y)) = self.pointer.take() {
                    send(client, X11Event::PointerEvent((x, y, 0).into())).await?;
                }
                return Ok(());
            }
        };
        send(client, event).await
    }
}

pub(crate) async fn send(client: &VncClient, event: X11Event) -> Result<(), Failure> {
    client.input(event).await.map_err(|_| Failure::Disconnected)
}
