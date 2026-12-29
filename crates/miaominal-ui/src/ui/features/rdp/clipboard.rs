use super::*;
use gpui_kit::component::{WindowExt, notification::Notification};
use miaominal_services::embedded_rdp::{ClipboardAction, ClipboardError, ClipboardResult};

pub(super) struct Transfer {
    _task: Task<()>,
    identity: Rc<()>,
    sending: bool,
}

impl Transfer {
    pub(super) fn label(&self) -> String {
        tr(if self.sending {
            "rdp.desktop.offering_text"
        } else {
            "rdp.desktop.receiving_text"
        })
    }
}

impl Desktop {
    pub(super) fn cancel_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.session.as_mut() {
            session.cancel_clipboard();
        }
        if self.transfer.take().is_some() {
            cx.emit(DesktopEvent::ChromeChanged);
        }
    }

    // A menu owns focus while it is open. Transfer control back to this
    // desktop first, then require the same foreground owner at both ends.
    fn clipboard_focused(&self, window: &Window) -> bool {
        self.captured && self.foreground(window) && self.focus.is_focused(window)
    }

    pub(super) fn transfer_text(
        &mut self,
        sending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.preferences().clipboard
            || self.transfer.is_some()
            || !self.clipboard_focused(window)
        {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let action = if sending {
            // ClipboardItem::text() can stringify file paths. Only accept a
            // single string entry; never forward files, images or metadata.
            let mut entries = cx
                .read_from_clipboard()
                .into_iter()
                .flat_map(ClipboardItem::into_entries);
            let (Some(ClipboardEntry::String(text)), None) = (entries.next(), entries.next())
            else {
                window.push_notification(
                    Notification::warning(tr("rdp.desktop.local_text_only")),
                    cx,
                );
                return;
            };
            ClipboardAction::Send(Zeroizing::new(text.into_text()))
        } else {
            ClipboardAction::Receive
        };
        let result = session.clipboard(action);
        let generation = self.generation;
        let identity = Rc::new(());
        let requested = identity.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = result.await;
            let _ = view.update_in(cx, |this, window, cx| {
                if this.generation != generation
                    || !this
                        .transfer
                        .as_ref()
                        .is_some_and(|transfer| Rc::ptr_eq(&transfer.identity, &requested))
                {
                    return;
                }
                this.cancel_clipboard(cx);
                cx.notify();
                if !this.clipboard_focused(window) {
                    return;
                }
                let note = match result {
                    Ok(ClipboardResult::Received(mut text)) if !sending => {
                        cx.write_to_clipboard(ClipboardItem::new_string(std::mem::take(
                            &mut *text,
                        )));
                        Notification::info(tr("rdp.desktop.received"))
                    }
                    Ok(ClipboardResult::Sent) if sending => {
                        Notification::info(tr("rdp.desktop.sent"))
                    }
                    Ok(_) => return,
                    Err(error) => Notification::warning(tr(match error {
                        ClipboardError::Unavailable => "rdp.desktop.clipboard_unavailable",
                        ClipboardError::NoText if sending => "rdp.desktop.local_text_only",
                        ClipboardError::NoText => "rdp.desktop.remote_text_only",
                        ClipboardError::TooLarge => "rdp.desktop.text_too_large",
                        ClipboardError::Busy => "rdp.desktop.clipboard_busy",
                        ClipboardError::Timeout => "rdp.desktop.clipboard_timeout",
                    })),
                };
                window.push_notification(note, cx);
            });
        });
        self.transfer = Some(Transfer {
            _task: task,
            identity,
            sending,
        });
        cx.emit(DesktopEvent::ChromeChanged);
        cx.notify();
    }
}
